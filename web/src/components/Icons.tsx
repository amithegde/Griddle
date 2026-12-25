const PATHS = {
  left: "M10 3 5 8l5 5",
  right: "M6 3l5 5-5 5",
  minus: "M3.5 8h9",
  plus: "M3.5 8h9M8 3.5v9",
  swap: "M3 5h9.5m-2.500-2.5L12.500 5 10 7.500M13 11H3.500m2.500-2.5L3.500 11 6 13.500",
  side: "M2.500 8.500 6 12l7.500-8",
  calendar: "M3 4h10v9H3zM3 7h10M6 2.500v3M10 2.500v3",
  eye: "M1.500 8S4 3.500 8 3.500 14.500 8 14.500 8 12 12.500 8 12.500 1.500 8 1.500 8zM8 6a2 2 0 1 1 0 4 2 2 0 0 1 0-4z",
  eyeOff: "M1.500 8S4 3.500 8 3.500 14.500 8 14.500 8 12 12.500 8 12.500 1.500 8 1.500 8zM2.500 13.500l11-11",
  close: "M4 4l8 8M12 4l-8 8",
  target: "M8 2a6 6 0 1 0 6 6M8 5a3 3 0 1 0 3 3M8 8l5.500-5.500",
  down: "M4 4l8 8M12 6v6H6",
  up: "M4 12l8-8M6 4h6v6",
  table: "M2.500 3h11v10h-11zM2.500 6.500h11M2.500 9.700h11M7 6.500V13",
  graph: "M2.500 3v10h11M4.500 10l3-4 2 2.500 3-4",
} as const;

export function Icon({ name, size = 14 }: { name: keyof typeof PATHS; size?: number }) {
  return (
    <svg className="icon" viewBox="0 0 16 16" width={size} height={size} aria-hidden="true">
      <path d={PATHS[name]} />
    </svg>
  );
}
