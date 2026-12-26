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

/** A gain or loss, always with its sign: `+$120`, `−$45.00`. */
export const gain = (cents: number): string => `${cents > 0 ? "+" : ""}${money(cents)}`;

export const bound = (value: PayoffBound): string =>
  value.kind === "unbounded" ? "Unlimited" : money(value.cents);

export function signed(value: number, decimals: number): string {
  return `${value >= 0 ? "+" : "−"}${Math.abs(value).toFixed(decimals)}`;
}

export const expiry = (key: ExpirationKey): string =>
  key.settlement === "am" ? `${key.date} AM` : key.date;

export const contractName = (contract: OptionContract): string =>
  `${strike(contract.strike)}${contract.right === "call" ? "C" : "P"}`;

export interface OptionParts {
  root: string;
  /** YYYY-MM-DD. */
  date: string;
  right: "call" | "put";
  strike: number;
}

/** What an OSI symbol says, for order history, where full contract metadata may be absent. */
export function optionParts(symbol: string): OptionParts | null {
  const parts = /^(.+?)\s*(\d{2})(\d{2})(\d{2})([CP])(\d{8})$/.exec(symbol);
  if (!parts) return null;
  const [, root = "", year, month, day, right, thousandths] = parts;
  return {
    root: root.trimEnd(),
    date: `20${year}-${month}-${day}`,
    right: right === "C" ? "call" : "put",
    strike: Number(thousandths) * 10,
  };
}

export function optionLabel(symbol: string): string {
  const option = optionParts(symbol);
  if (!option) return symbol;
  const { root, date, right } = option;
  return `${root} ${strike(option.strike)}${right === "call" ? "C" : "P"} · ${dayName(date)} ’${date.slice(2, 4)}`;
}

/** Capitalizes host enum values for display. */
export const title = (value: string): string => value.charAt(0).toUpperCase() + value.slice(1);

/** What traders call each instruction, and what that stands for. */
export const instructionName = {
  buyToOpen: ["BTO", "Buy to open"],
  sellToOpen: ["STO", "Sell to open"],
  buyToClose: ["BTC", "Buy to close"],
  sellToClose: ["STC", "Sell to close"],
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
  hourCycle: "h23",
});

/** An exchange-zone time, labeled: `Thu Dec 24 21:00 ET`. */
export function time(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || !Number.isFinite(new Date(ms).getTime())) return UNKNOWN;
  const part = Object.fromEntries(eastern.formatToParts(ms).map((p) => [p.type, p.value]));
  return `${part.weekday} ${part.month} ${part.day} ${part.hour}:${part.minute} ET`;
}

const easternSeconds = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hourCycle: "h23",
});

/** A time of day to the second: `21:00:05 ET`. */
export const clockTime = (ms: number): string => `${easternSeconds.format(ms)} ET`;

/** How long something took: `12 ms`, `1.2 s`. */
export const elapsed = (ms: number): string =>
  ms < 1_000 ? `${ms} ms` : `${(ms / 1_000).toFixed(1)} s`;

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

/** `value` with a thousands separator in its whole part. */
export function grouped(value: number, decimals: number): string {
  const [whole = "", fraction] = Math.abs(value).toFixed(decimals).split(".");
  const separated = whole.replace(/\B(?=(\d{3})+$)/g, ",");
  const sign = value < 0 && Number(Math.abs(value).toFixed(decimals)) !== 0 ? "−" : "";
  return `${sign}${separated}${fraction ? `.${fraction}` : ""}`;
}

export const groupedPrice = (amount: number, decimals = 2): string =>
  grouped(amount / PRICE_SCALE, decimals);

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** The parts of an ET calendar date written as YYYY-MM-DD. */
const dateParts = (date: string) => {
  const [year = 0, month = 1, day = 1] = date.split("-").map(Number);
  return { year, month, day };
};

/** `Dec`, or `Jan '27` for another year than today's. */
export function monthName(date: string, today: string): string {
  const { year, month } = dateParts(date);
  const name = MONTHS[month - 1] ?? "";
  return year === dateParts(today).year ? name : `${name} '${String(year).slice(2)}`;
}

/** `Dec 31`. */
export function dayName(date: string): string {
  const { month, day } = dateParts(date);
  return `${MONTHS[month - 1] ?? ""} ${day}`;
}

/** `12/31`, with the year for another year than today's. */
export function shortDate(date: string, today: string): string {
  const { year, month, day } = dateParts(date);
  const short = `${month}/${day}`;
  return year === dateParts(today).year ? short : `${short}/${String(year).slice(2)}`;
}

/** The index symbols and roots that the host also takes as one. */
const INDEXES: Record<string, string> = {
  SPX: "SPX",
  NDX: "NDX",
  RUT: "RUT",
  VIX: "VIX",
  XSP: "XSP",
  DJX: "DJX",
  OEX: "OEX",
  SPXW: "SPX",
  SPXO: "SPX",
  NDXP: "NDX",
  RUTW: "RUT",
  VIXW: "VIX",
};

/** One name for an index, whose quote symbol and option roots differ: `SPX`. */
export function symbolName(symbol: string): string {
  const name = symbol.trim().toUpperCase();
  return INDEXES[name.replace(/^\$/, "")] ?? name;
}

/** `SPX 7405P 12/31/26`. */
export function legTitle(contract: OptionContract): string {
  const { date, root, settlement } = contract.expiration.key;
  const { year, month, day } = dateParts(date);
  const am = settlement === "am" ? " AM" : "";
  return `${symbolName(root)} ${contractName(contract)} ${month}/${day}/${String(year).slice(2)}${am}`;
}

const easternFields = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  weekday: "short",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});

export interface EasternTime {
  /** YYYY-MM-DD. */
  date: string;
  /** `Thu`. */
  weekday: string;
  /** `23:28`. */
  clock: string;
}

export function easternTime(ms: number): EasternTime {
  const part = Object.fromEntries(easternFields.formatToParts(ms).map((p) => [p.type, p.value]));
  return {
    date: `${part.year}-${part.month}-${part.day}`,
    weekday: part.weekday ?? "",
    clock: `${part.hour}:${part.minute}`,
  };
}

/** Calendar days on the ET calendar from `from` to `to`. */
export function daysBetween(from: number, to: number): number {
  const midnight = (ms: number) => Date.parse(`${easternTime(ms).date}T00:00:00Z`);
  return Math.round((midnight(to) - midnight(from)) / 86_400_000);
}

/** `40m`, `9h` or, from a day on, `6d` as the calendar counts them. */
export function timeUntil(from: number, to: number): string {
  const minutes = Math.max(0, Math.round((to - from) / 60_000));
  if (minutes < 60) return `${minutes}m`;
  return minutes < 1440 ? `${Math.round(minutes / 60)}h` : `${daysBetween(from, to)}d`;
}

/** `Thu Dec 31 16:00 ET`. */
export function valuationTime(ms: number): string {
  const { date, weekday, clock } = easternTime(ms);
  return `${weekday} ${dayName(date)} ${clock} ET`;
}
