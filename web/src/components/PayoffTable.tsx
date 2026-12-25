import { useEffect, useRef } from "react";

import type { PayoffTable as Table } from "../api.gen";
import type { Desk } from "../desk";
import { dayName, easternTime, groupedPrice, signed, UNKNOWN } from "../format";
import { cellText, type Scale } from "../measure";
import { heat, runs, tableSize } from "../table";
import { useSize } from "./useSize";

export function PayoffTable({
  desk,
  table,
  scale,
}: {
  desk: Desk;
  table: Table | null;
  scale: Scale;
}) {
  const box = useRef<HTMLDivElement>(null);
  const { width, height } = useSize(box, 800, 300);
  const wanted = tableSize(width, height);
  useEffect(() => {
    desk.setTableSize({ rows: wanted.rows, columns: wanted.columns });
  }, [desk, wanted.rows, wanted.columns]);
  return (
    <div ref={box} className="heat-box">
      {table && table.dates.length > 0 ? (
        <Heat desk={desk} table={table} scale={scale} />
      ) : (
        <div className="empty">{desk.analysisWaiting ? "Loading table…" : "Table unavailable"}</div>
      )}
    </div>
  );
}

function Heat({ desk, table, scale }: { desk: Desk; table: Table; scale: Scale }) {
  const times = table.dates.map(easternTime);
  const spot = desk.spot;
  const rows = table.rows;
  const most = Math.max(
    0,
    ...rows.flatMap((row) => row.profitLossCents.map((cents) => Math.abs(cents ?? 0))),
  );
  let spotRow = -1;
  if (spot !== null) {
    rows.forEach((row, index) => {
      if (spotRow < 0 || Math.abs(row.spot - spot) < Math.abs(rows[spotRow]!.spot - spot)) {
        spotRow = index;
      }
    });
  }
  // Whole prices are enough unless the rows are closer than a point.
  const gap = rows.length > 1 ? Math.abs(rows[0]!.spot - rows[1]!.spot) : 0;
  const decimals = gap >= 10_000 ? 0 : 2;
  const header = (row: number, start: number, length: number) => ({
    gridRow: row,
    gridColumn: `${start + 2} / span ${length}`,
  });
  return (
    <div
      className="heat"
      role="table"
      aria-label="Payoff table"
      style={{
        gridTemplateColumns: `112px repeat(${times.length}, minmax(0, 1fr))`,
        gridTemplateRows: `repeat(3, 16px) repeat(${rows.length}, minmax(0, 1fr))`,
      }}
    >
      {runs(times.map((time) => time.date.slice(0, 7))).map((month) => (
        <span key={month.key} className="heat-month" style={header(1, month.start, month.length)}>
          {dayName(`${month.key}-01`).split(" ")[0]}
        </span>
      ))}
      {runs(times.map((time) => time.date)).map((day) => (
        <span key={day.key} className="heat-day" style={header(2, day.start, day.length)}>
          {Number(day.key.slice(8))} <small>{times[day.start]!.weekday.slice(0, 2)}</small>
        </span>
      ))}
      {times.map((time, column) => (
        <span key={column} className="heat-time" style={header(3, column, 1)}>
          {time.clock}
        </span>
      ))}
      {rows.map((row, index) => (
        <div key={row.spot} role="row" className={`heat-row ${index === spotRow ? "at-spot" : ""}`}>
          <span role="rowheader" className="heat-price">
            <b>{groupedPrice(row.spot, decimals)}</b>
            <small>{spot ? `${signed((row.spot / spot - 1) * 100, 1)}%` : UNKNOWN}</small>
          </span>
          {row.profitLossCents.map((cents, column) => (
            <span key={column} role="cell" style={{ backgroundColor: heat(cents, most) }}>
              {cellText(scale, cents)}
            </span>
          ))}
        </div>
      ))}
    </div>
  );
}
