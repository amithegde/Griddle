// Each expiry a leg uses has its own color, nearest first, on every view.
const COLORS = [
  "[--expiry:var(--expiry-1)]",
  "[--expiry:var(--expiry-2)]",
  "[--expiry:var(--expiry-3)]",
  "[--expiry:var(--expiry-4)]",
];

/** Sets the color that `bg-expiry` and `text-expiry` show inside an element. */
export const expiryColor = (index: number): string => COLORS[index % COLORS.length]!;
