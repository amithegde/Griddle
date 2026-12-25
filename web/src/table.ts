// Sizing, header grouping and colour of the payoff table.
import type { TableSize } from "./api.gen";

export const HEADER_PX = 48;
export const ROW_HEADER_PX = 112;
const ROW_PX = 17;
const COLUMN_PX = 68;

/** As many rows and columns as stay readable in the space. */
export function tableSize(width: number, height: number): TableSize {
  const fit = Math.floor((height - HEADER_PX) / ROW_PX);
  const rows = Math.min(41, Math.max(5, fit % 2 === 0 ? fit - 1 : fit));
  const columns = Math.min(16, Math.max(2, Math.floor((width - ROW_HEADER_PX) / COLUMN_PX)));
  return { rows, columns };
}

export interface Run {
  key: string;
  start: number;
  length: number;
}

/** Consecutive equal keys, for headers spanning several columns. */
export function runs(keys: string[]): Run[] {
  const found: Run[] = [];
  keys.forEach((key, index) => {
    const last = found.at(-1);
    if (last?.key === key) last.length += 1;
    else found.push({ key, start: index, length: 1 });
  });
  return found;
}

/** Heat colour by sign, stronger the larger `cents` is beside `most`. */
export function heat(cents: number | null, most: number): string {
  if (cents === null || cents === 0 || most <= 0) return "transparent";
  const share = Math.min(Math.abs(cents) / most, 1);
  // Capped so that text stays readable on the strongest cell.
  const alpha = 0.06 + share * (cents > 0 ? 0.34 : 0.52);
  const color = cents > 0 ? "--pos" : "--neg";
  return `color-mix(in srgb, var(${color}) ${(alpha * 100).toFixed(1)}%, transparent)`;
}
