// Geometry of the strike number line. Prices are in API units.

/** Screen pixels between two neighbouring strikes at the usual step. */
export const STEP_PX = 12;
const LABEL_PX = 56;
/** Strikes either side of spot that decide the usual step. */
const NEAR = 15;

/** The most common gap between listed strikes near `spot`; `strikes` ascend. */
export function commonStep(strikes: number[], spot: number): number | null {
  const after = strikes.findIndex((strike) => strike >= spot);
  const middle = after < 0 ? strikes.length - 1 : after;
  const near = strikes.slice(Math.max(middle - NEAR, 0), middle + NEAR + 1);
  const counts = new Map<number, number>();
  for (let index = 1; index < near.length; index += 1) {
    const gap = near[index]! - near[index - 1]!;
    counts.set(gap, (counts.get(gap) ?? 0) + 1);
  }
  let best: number | null = null;
  for (const [gap, count] of counts) {
    if (best === null || count > counts.get(best)!) best = gap;
  }
  return best;
}

/** The smallest round multiple of `step` whose labels stay apart. */
export function labelStep(step: number): number {
  const needed = LABEL_PX / STEP_PX;
  for (let decade = 1; ; decade *= 10) {
    for (const factor of [1, 2, 5]) {
      if (factor * decade >= needed) return step * factor * decade;
    }
  }
}

/** Keeps the view on listed strikes; `half` is half the view's width in price. */
export function clampCenter(center: number, low: number, high: number, half: number): number {
  // A range narrower than the view may sit anywhere within itself.
  const room = high - low > 2 * half;
  const [from, to] = room ? [low + half, high - half] : [low, high];
  return Math.min(Math.max(center, from), to);
}

/** The entry nearest `price` in a list ascending by strike. */
export function nearest<T>(entries: T[], price: number, strikeOf: (entry: T) => number): T | undefined {
  let best: T | undefined;
  for (const entry of entries) {
    if (best === undefined || Math.abs(strikeOf(entry) - price) < Math.abs(strikeOf(best) - price)) {
      best = entry;
    }
  }
  return best;
}

/**
 * The left edge for a box wanted centred on `center`: there if it is free, else
 * in the nearest gap within `[from, to]` that keeps it `gap` clear of what is
 * `taken`. Null when nothing holds it.
 */
export function placeBeside(
  center: number,
  width: number,
  taken: [from: number, to: number][],
  gap: number,
  [from, to]: [number, number],
): number | null {
  const wanted = Math.min(Math.max(center - width / 2, from), to - width);
  const free = [wanted, ...taken.flatMap(([left, right]) => [left - gap - width, right + gap])].filter(
    (at) =>
      at >= from &&
      at + width <= to &&
      taken.every(([left, right]) => at + width + gap <= left || at >= right + gap),
  );
  return nearest(free, wanted, (at) => at) ?? null;
}

/**
 * Left edges for boxes wanted centred on `centers`, shifted as little as
 * needed to stay `gap` apart and, where they fit, within `[from, to]`.
 */
export function spread(
  boxes: { center: number; width: number }[],
  gap: number,
  from = -Infinity,
  to = Infinity,
): number[] {
  const order = boxes.map((_, index) => index).sort((a, b) => boxes[a]!.center - boxes[b]!.center);
  // Overlapping neighbours merge into one group centred on what its members wanted.
  interface Group {
    members: number[];
    left: number;
    width: number;
  }
  const place = (members: number[]): Group => {
    let width = -gap;
    let wanted = 0;
    for (const index of members) {
      const offset = width + gap;
      width = offset + boxes[index]!.width;
      wanted += boxes[index]!.center - offset - boxes[index]!.width / 2;
    }
    const left = Math.max(from, Math.min(wanted / members.length, to - width));
    return { members, width, left };
  };
  const groups: Group[] = [];
  for (const index of order) {
    let group = place([index]);
    for (let previous = groups.at(-1); previous; previous = groups.at(-1)) {
      if (previous.left + previous.width + gap <= group.left) break;
      groups.pop();
      group = place([...previous.members, ...group.members]);
    }
    groups.push(group);
  }
  const lefts = boxes.map(() => 0);
  for (const group of groups) {
    let at = group.left;
    for (const index of group.members) {
      lefts[index] = at;
      at += boxes[index]!.width + gap;
    }
  }
  return lefts;
}
