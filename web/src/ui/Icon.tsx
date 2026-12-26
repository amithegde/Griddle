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
  search: "M7 2.500a4.500 4.500 0 1 1 0 9 4.500 4.500 0 0 1 0-9zM10.300 10.300 13.500 13.500",
  positions: "M2.500 5.500h11v7.500h-11zM5.500 5.500V3h5v2.500M2.500 9h11",
  orders: "M3 3h10v10H3zM5 6h6M5 8h6M5 10h4",
  builder: "M2.500 11.500h3.500l4-7h3.500M2.500 4.500h3.500l4 7h3.500",
  strategies: "M2.500 8l5.500-5h4.500l1.500 1.500V9l-5 5-6.500-6zM10.500 5.500v.010",
  analytics: "M3 13V8.500M6.500 13V3M10 13V6.500M13.500 13V10",
  jobs: "M8 2.500a5.500 5.500 0 1 1 0 11 5.500 5.500 0 0 1 0-11zM8 5v3l2 1.500",
  settings: "M2.500 5H8.500M12 5h1.500M10.250 3.250a1.750 1.750 0 1 1 0 3.500 1.750 1.750 0 0 1 0-3.500zM2.500 11H4M7.500 11h6M5.750 9.250a1.750 1.750 0 1 1 0 3.500 1.750 1.750 0 0 1 0-3.500z",
  logo: "M2 11h4l4-6h4",
  sidebar: "M2.500 3h11v10h-11zM6.500 3v10",
  palette: "M8 2a6 6 0 1 0 0 12c1.500 0 1.500-1 1.200-1.800-.500-1.200.300-2.200 1.500-2.200H12c1.300 0 2-.900 2-2.200C14 4.500 11.300 2 8 2zM5 8v.010M6.500 5v.010M9.500 4.800v.010",
  copy: "M6 6h7.500v7.500H6zM3.500 10H2.500V2.500H10v1",
  alert: "M8 2.500 14 13H2zM8 6.500v3M8 11.200v.010",
  info: "M8 2.500a5.500 5.500 0 1 1 0 11 5.500 5.500 0 0 1 0-11zM8 7.500v3.500M8 5v.010",
  check: "M3.500 8.500l3 3 6-7",
} as const;
export type IconName = keyof typeof PATHS;

export function Icon({ name, size = 14 }: { name: IconName; size?: number }) {
  return (
    <svg
      viewBox="0 0 16 16"
      width={size}
      height={size}
      aria-hidden="true"
      className="shrink-0 fill-none stroke-current stroke-[1.5]"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d={PATHS[name]} />
    </svg>
  );
}
