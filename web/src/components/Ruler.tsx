import { useEffect, useRef, useState, type PointerEvent } from "react";

import { PRICE_SCALE, type OptionContract } from "../api.gen";
import { isBuy, type Desk } from "../desk";
import { contractName, strike } from "../format";
import { useSize } from "./useSize";

const AXIS = 55;
const HEIGHT = 112;

type Drag = { kind: "pan"; from: number } | { kind: "leg"; index: number };

export function Ruler({ desk }: { desk: Desk }) {
  const svg = useRef<SVGSVGElement>(null);
  const { width } = useSize(svg, 800, HEIGHT);
  const [offset, setOffset] = useState(0);
  const [zoom, setZoom] = useState(1);
  const drag = useRef<Drag | null>(null);

  // React's wheel listener is passive and could not stop the page scrolling.
  useEffect(() => {
    const element = svg.current;
    if (!element) return;
    const wheel = (event: WheelEvent) => {
      event.preventDefault();
      setZoom((value) => Math.min(20, Math.max(1, value * Math.exp(-event.deltaY * 0.004))));
    };
    element.addEventListener("wheel", wheel, { passive: false });
    return () => element.removeEventListener("wheel", wheel);
  }, []);

  const strikes = desk.chain.map((row) => row.strike);
  const low = strikes[0] ?? 0;
  const span = Math.max((strikes.at(-1) ?? 0) - low, PRICE_SCALE);
  const x = (value: number) =>
    24 + (width - 48) * (((value - low) / span - 0.5) * zoom + 0.5) + offset;

  const down = (event: PointerEvent<SVGSVGElement>) => {
    const chip = (event.target as Element).closest("[data-leg]")?.getAttribute("data-leg");
    if (chip !== null && chip !== undefined && !desk.builderLocked) {
      drag.current = { kind: "leg", index: Number(chip) };
      desk.selectLeg(Number(chip));
    } else {
      drag.current = { kind: "pan", from: event.clientX };
    }
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };

  const move = (event: PointerEvent<SVGSVGElement>) => {
    const current = drag.current;
    if (!current || event.buttons === 0) return;
    if (current.kind === "pan") {
      const by = event.clientX - current.from;
      drag.current = { kind: "pan", from: event.clientX };
      setOffset((value) => Math.min(12_000, Math.max(-12_000, value + by)));
      return;
    }
    const leg = desk.legs[current.index];
    if (!leg) return;
    const cursor = event.clientX - event.currentTarget.getBoundingClientRect().left;
    let nearest: OptionContract | undefined;
    for (const row of desk.chain) {
      const contract = row[leg.contract.right]?.contract;
      if (
        contract &&
        (!nearest || Math.abs(x(contract.strike) - cursor) < Math.abs(x(nearest.strike) - cursor))
      ) {
        nearest = contract;
      }
    }
    if (nearest) desk.moveStrike(current.index, nearest);
  };

  // Strikes in view, labelled where labels do not collide.
  const ticks: { strike: number; at: number; labelled: boolean }[] = [];
  for (const tick of strikes) {
    const at = x(tick);
    if (at < 16 || at > width - 30) continue;
    const previous = ticks.findLast((earlier) => earlier.labelled);
    ticks.push({ strike: tick, at, labelled: !previous || at - previous.at >= 60 });
  }
  return (
    <svg
      ref={svg}
      className="ruler"
      role="img"
      aria-label="Strike ruler"
      onPointerDown={down}
      onPointerMove={move}
      onPointerUp={() => (drag.current = null)}
      onPointerCancel={() => (drag.current = null)}
    >
      {strikes.length === 0 ? (
        <text x={12} y={AXIS} className="axis-text">
          No listed strikes.
        </text>
      ) : (
        <line className="axis" x1={0} x2={width} y1={AXIS} y2={AXIS} />
      )}
      {ticks.map((tick) => (
        <g key={tick.strike}>
          <line className="axis" x1={tick.at} x2={tick.at} y1={AXIS - 4} y2={AXIS + 4} />
          {tick.labelled && (
            <text x={tick.at - 12} y={AXIS + 44} className="axis-text">
              {strike(tick.strike)}
            </text>
          )}
        </g>
      ))}
      {desk.spot !== null && (
        <g className="ruler-spot">
          <line x1={x(desk.spot)} x2={x(desk.spot)} y1={AXIS - 41} y2={AXIS + 31} />
          <text x={x(desk.spot) + 4} y={AXIS - 40}>
            {desk.symbol}
          </text>
        </g>
      )}
      {desk.legs.map((leg, index) => {
        const buy = isBuy(leg.order.instruction);
        const quote = desk.quote(leg.order.symbol);
        const doubtful = quote?.bid === 0 || quote?.feed === "stale";
        const color = desk.expiryIndex(leg.contract.expiration.key);
        const top = AXIS + (buy ? -32 : 10);
        const left = x(leg.contract.strike) - 28;
        return (
          <g
            key={`${leg.order.symbol} ${leg.order.instruction}`}
            data-leg={index}
            className={`leg-chip ${leg.contract.right} ${buy ? "long" : "short"} ${desk.selectedLeg === index ? "selected" : ""}`}
          >
            {doubtful && <title>Bid is zero or the quote is stale.</title>}
            <rect x={left + 0.5} y={top + 0.5} width={55} height={19} />
            <rect className={`expiry-${color === null ? 0 : (color % 4) + 1}`} x={left} y={top} width={3} height={20} />
            <text x={left + 7} y={top + 14}>
              {contractName(leg.contract)}
              {doubtful ? "!" : ""}
            </text>
          </g>
        );
      })}
    </svg>
  );
}
