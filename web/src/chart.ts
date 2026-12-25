// Axis and label geometry for the payoff graph.

export interface Ticks {
  step: number;
  values: number[];
}

/** Round values, in steps of 1, 2 or 5 times a power of ten, within `[low, high]`. */
export function niceTicks(low: number, high: number, most: number): Ticks {
  const span = high - low;
  if (!(span > 0) || most < 1) return { step: 0, values: [low] };
  const rough = span / most;
  const power = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 5, 10].find((factor) => factor * power >= rough * (1 - 1e-9))! * power;
  const values: number[] = [];
  const last = Math.floor(high / step + 1e-9);
  for (let index = Math.ceil(low / step - 1e-9); index <= last; index += 1) {
    values.push(index * step + 0);
  }
  return { step, values };
}

/** Decimals that tell apart values `step` apart. */
export const stepDecimals = (step: number): number =>
  step >= 1 || step <= 0 ? 0 : Math.min(Math.ceil(-Math.log10(step) - 1e-9), 4);
