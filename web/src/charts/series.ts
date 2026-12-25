// The colors a series may take, as whole class names so Tailwind finds them.
export const SERIES = {
  call: { stroke: "stroke-call", fill: "fill-call", bg: "bg-call" },
  put: { stroke: "stroke-put", fill: "fill-put", bg: "bg-put" },
} as const;
export type SeriesColor = keyof typeof SERIES;
