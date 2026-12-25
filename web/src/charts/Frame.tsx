import {
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
  type SVGAttributes,
} from "react";

import { cx } from "../ui/tone";
import { useSize } from "../ui/useSize";
import { axisTicks, plotArea, type Plot, type Scale } from "./scale";

const MARGIN = { left: 56, right: 14, top: 12, bottom: 22 };
/** Pixels an arrow key moves the crosshair. */
const KEY_STEP = 8;

/**
 * Sizes a chart to its box and follows the pointer, or the arrow keys, across
 * it. `draw` returns the SVG; `tip` returns the readout at a pixel, if any.
 */
export function Frame({
  label,
  margin,
  className,
  draw,
  tip,
  legend,
}: {
  label: string;
  margin?: Partial<typeof MARGIN>;
  className?: string;
  draw: (plot: Plot, hover: number | null) => ReactNode;
  tip?: (plot: Plot, at: number) => ReactNode;
  /** Laid over the plot's top corner on `side`, where the lines leave room. */
  legend?: { keys: LineKey[]; side: "left" | "right" };
}) {
  const box = useRef<HTMLDivElement>(null);
  const size = useSize(box, 800, 260);
  const [at, setAt] = useState<number | null>(null);
  const plot = plotArea(size, { ...MARGIN, ...margin });
  // A narrower box may have left the crosshair outside.
  const hover = at !== null && at >= plot.left && at <= plot.right ? at : null;
  const move = (event: PointerEvent<HTMLDivElement>) =>
    setAt(event.clientX - event.currentTarget.getBoundingClientRect().left);
  const keydown = (event: KeyboardEvent) => {
    const by = event.key === "ArrowLeft" ? -KEY_STEP : event.key === "ArrowRight" ? KEY_STEP : 0;
    if (by === 0) return;
    event.preventDefault();
    const from = hover ?? (plot.left + plot.right) / 2;
    setAt(Math.min(Math.max(from + by, plot.left), plot.right));
  };
  const readout = hover === null ? null : tip?.(plot, hover);
  return (
    <div
      ref={box}
      tabIndex={0}
      role="group"
      aria-label={label}
      className={cx("relative min-h-0 flex-1 overflow-hidden select-none", className)}
      onPointerMove={move}
      onPointerLeave={() => setAt(null)}
      onKeyDown={keydown}
      onBlur={() => setAt(null)}
    >
      <svg
        role="img"
        aria-label={label}
        width={size.width}
        height={size.height}
        className="absolute top-0 left-0"
      >
        {draw(plot, hover)}
      </svg>
      {legend && (
        <ul
          className="pointer-events-none absolute flex flex-col rounded-sm bg-surface/80 px-1.5 py-0.5 text-sm text-secondary"
          style={{
            top: plot.top + 4,
            ...(legend.side === "left"
              ? { left: plot.left + 6 }
              : { right: size.width - plot.right + 6 }),
          }}
        >
          {legend.keys.map(({ name, line }) => (
            <li key={line} className="flex items-center gap-2 whitespace-nowrap">
              <LineSwatch line={line} />
              {name}
            </li>
          ))}
        </ul>
      )}
      {hover !== null && readout && (
        <div
          role="status"
          className={cx(
            "pointer-events-none absolute z-10 flex flex-col gap-0.5 rounded-md border border-line-strong bg-surface px-2.5 py-1.5 text-sm whitespace-nowrap shadow-pop",
            hover > (plot.left + plot.right) / 2 && "-translate-x-full",
          )}
          style={{ top: plot.top + 6, left: hover + (hover > (plot.left + plot.right) / 2 ? -12 : 12) }}
        >
          {readout}
        </div>
      )}
    </div>
  );
}

/** How a line is drawn when several share a color: the later, the fainter. */
export type LineStyle = "solid" | "dashed" | "dotted";

export interface LineKey {
  name: string;
  line: LineStyle;
}

export const LINES: Record<LineStyle, SVGAttributes<SVGPathElement>> = {
  solid: { strokeWidth: 2.25 },
  dashed: { strokeWidth: 1.75, strokeDasharray: "7 5", opacity: 0.85 },
  dotted: { strokeWidth: 1.75, strokeDasharray: "0.1 4", strokeLinecap: "round", opacity: 0.75 },
};

const LineSwatch = ({ line }: { line: LineStyle }) => (
  <svg width="24" height="4" aria-hidden="true" className="shrink-0 stroke-current">
    <path d="M1 2h22" {...LINES[line]} />
  </svg>
);

/** One line of a readout: the value first, then what it is. */
export function TipRow({
  value,
  name,
  mark,
  line,
  className,
}: {
  value: string;
  name?: string;
  /** The series' background class, for its key. */
  mark?: string;
  line?: LineStyle;
  className?: string;
}) {
  return (
    <span className="flex items-center gap-1.5">
      {line && <LineSwatch line={line} />}
      {mark && <span className={cx("h-0.5 w-2.5 rounded-full", mark)} />}
      <strong className={cx("font-semibold", className)}>{value}</strong>
      {name && <span className="text-muted">{name}</span>}
    </span>
  );
}

export function AxisX({
  plot,
  scale,
  format,
  grid = false,
}: {
  plot: Plot;
  scale: Scale;
  format: (value: number, decimals: number) => string;
  grid?: boolean;
}) {
  const { values, decimals } = axisTicks(scale, 72);
  return values.map((value) => {
    const x = scale(value);
    return (
      <g key={value}>
        {grid && (
          <line x1={x} x2={x} y1={plot.top} y2={plot.bottom} className="stroke-line" />
        )}
        {x > plot.left + 18 && x < plot.right - 16 && (
          <text x={x} y={plot.bottom + 16} textAnchor="middle" className="fill-muted text-xs">
            {format(value, decimals)}
          </text>
        )}
      </g>
    );
  });
}

export function AxisY({
  plot,
  scale,
  format,
}: {
  plot: Plot;
  scale: Scale;
  format: (value: number, decimals: number) => string;
}) {
  const { values, decimals } = axisTicks(scale, Math.max(34, plot.height / 10));
  return values.map((value) => (
    <g key={value}>
      <line
        x1={plot.left}
        x2={plot.right}
        y1={scale(value)}
        y2={scale(value)}
        className="stroke-line"
      />
      <text x={plot.left - 8} y={scale(value) + 4} textAnchor="end" className="fill-muted text-xs">
        {format(value, decimals)}
      </text>
    </g>
  ));
}

/** A dashed reference across the plot, such as spot. */
export function MarkX({ plot, x, label }: { plot: Plot; x: number; label?: string }) {
  if (x < plot.left || x > plot.right) return null;
  return (
    <g className="pointer-events-none">
      <line
        x1={x}
        x2={x}
        y1={plot.top}
        y2={plot.bottom}
        strokeDasharray="5 4"
        className="stroke-secondary"
      />
      {label && (
        <text x={x + 5} y={plot.top + 9} className="fill-secondary text-xs">
          {label}
        </text>
      )}
    </g>
  );
}

export function Crosshair({ plot, x }: { plot: Plot; x: number }) {
  return <line x1={x} x2={x} y1={plot.top} y2={plot.bottom} className="stroke-muted" />;
}

/** A point on a line, ringed so it shows where lines cross. */
export function Dot({ x, y, className }: { x: number; y: number; className: string }) {
  return <circle cx={x} cy={y} r="4.5" strokeWidth="2" className={cx("stroke-surface", className)} />;
}

export interface Key {
  name: string;
  /** The series' background class. */
  mark: string;
}

export function Legend({ keys }: { keys: Key[] }) {
  return (
    <ul className="flex shrink-0 gap-3 pr-2 text-sm text-secondary">
      {keys.map(({ name, mark }) => (
        <li key={name} className="flex items-center gap-1.5">
          <span className={cx("size-2 rounded-full", mark)} />
          {name}
        </li>
      ))}
    </ul>
  );
}
