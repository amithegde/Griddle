// One order of a draft: its legs, its terms, and what the host said about it.
import type {
  AnalyzeResponse,
  LimitPricing,
  OptionContract,
  OrderExecution,
  OrderLeg,
  OrderLimit,
  OrderTicket,
  PackageMarket,
  PriceEffect,
  TimeInForce,
} from "./api.gen";
import { limitPrice, parsePrice, parseQuantity } from "./format";

export interface Leg {
  /** Stays with the leg through every change to it, also to another order. */
  id: number;
  contract: OptionContract;
  order: OrderLeg;
  /** Left out of the analysis and the order, but kept in the builder. */
  excluded?: boolean;
  /** How many contracts closing or rolling each order put here, until the leg is edited. */
  shares?: Record<string, number>;
}

export type LimitUnit = "cash" | "points";

/** The most legs Schwab takes in one order. The host refuses more. */
export const MAX_LEGS = 4;
/** The most orders the host sends as one trade. */
export const MAX_ORDERS = 8;

export class OrderEntry {
  legs: Leg[] = [];
  quantityText = "1";
  limitText = "";
  limitEdited = false;
  preferredLimitUnit: LimitUnit = "cash";
  /** null while the limit follows the host midpoint. */
  manualEffect: PriceEffect | null = null;
  timeInForce: TimeInForce = "day";
  orderExecution: OrderExecution = "limit";
  profitTarget = false;
  stopPriceText = "";
  packageMarket: PackageMarket | null = null;
  limitPricing: LimitPricing | null = null;
  /** Of this order alone, and only while it fits the terms above. */
  analysis: AnalyzeResponse | null = null;

  constructor(readonly id: number) {}

  get includedLegs(): Leg[] {
    return this.legs.filter((leg) => !leg.excluded);
  }

  get quantity(): number | null {
    return parseQuantity(this.quantityText);
  }

  /** What was read for other legs says nothing about these. */
  forgetMarket(): void {
    this.packageMarket = null;
    this.limitPricing = null;
    this.analysis = null;
    this.followMidpoint();
  }

  followMidpoint(): void {
    if (this.limitEdited) return;
    const market = this.packageMarket;
    this.limitText = market && !market.stale ? this.formatLimit(market.mid.price) : "";
  }

  get limitUnit(): LimitUnit {
    return this.limitPricing?.cashMultiplier ? this.preferredLimitUnit : "points";
  }

  private get limitFactor(): number {
    return this.limitUnit === "cash" ? (this.limitPricing?.cashMultiplier ?? 1) : 1;
  }

  formatLimit(points: number): string {
    return limitPrice(points * this.limitFactor);
  }

  get enteredLimitPrice(): number | null {
    const value = parsePrice(this.limitText);
    if (value === null || value % this.limitFactor !== 0) return null;
    return value / this.limitFactor;
  }

  get priceEffect(): PriceEffect | null {
    if (this.manualEffect !== null) return this.manualEffect;
    const market = this.packageMarket?.mid.effect ?? this.limitPricing?.directionWithoutQuotes ?? null;
    const effects = this.limitPricing?.effects ?? [];
    if (effects.length === 1) return effects[0] ?? null;
    if (!this.limitEdited) return market;
    if (this.enteredLimitPrice === 0 && effects.includes("even")) return "even";
    return market === "even" ? null : market;
  }

  get orderLimit(): OrderLimit | null {
    if (!this.limitEdited) return this.packageMarket?.stale ? null : (this.packageMarket?.mid ?? null);
    const price = this.enteredLimitPrice;
    const effect = this.priceEffect;
    if (effect === null || price === null || (effect === "even") !== (price === 0)) return null;
    if (!this.limitPricing?.effects.includes(effect)) return null;
    return { effect, price };
  }

  /** The limit an analysis should use. The marks price the order without one. */
  get chosenLimit(): OrderLimit | null {
    return this.limitEdited && this.orderExecution === "limit" ? this.orderLimit : null;
  }

  /** What the whole order would cost now. Negative is a credit. */
  get cost(): number | null {
    if (this.orderExecution === "stop") return null;
    if (this.orderExecution === "market") return this.analysis?.naturalDebitCents ?? null;
    if (this.limitEdited && !this.orderLimit) return null;
    return this.analysis?.netDebitCents ?? null;
  }

  ticket(symbol: string): OrderTicket | null {
    const { quantity } = this;
    const limit = this.orderExecution === "limit" ? this.orderLimit : null;
    const stopPrice = this.orderExecution === "stop" ? parsePrice(this.stopPriceText) : null;
    if (quantity === null || (this.orderExecution === "limit" && limit === null) ||
      (this.orderExecution === "stop" && (stopPrice === null || stopPrice <= 0))) return null;
    return {
      symbol,
      legs: this.includedLegs.map((leg) => leg.order),
      quantity,
      limit,
      ...(this.orderExecution !== "limit" && { execution: this.orderExecution }),
      ...(stopPrice !== null && { stopPrice }),
      timeInForce: this.timeInForce,
    };
  }
}
