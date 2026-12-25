import { useState, type PointerEvent } from "react";

import type { Desk, Tab } from "../desk";
import { columns, lines, type Line } from "../portfolio";

const TABS: [Tab, string][] = [
  ["positions", "Positions"],
  ["groups", "Strategy groups"],
  ["open", "Open orders"],
  ["history", "Order history"],
];

const EMPTY: Record<Tab, string> = {
  positions: "No positions.",
  groups: "No strategy groups.",
  open: "No open orders.",
  history: "No orders in history.",
};

const ACTIONS: Record<Tab, number> = { positions: 136, groups: 332, open: 94, history: 94 };

export function Portfolio({ desk }: { desk: Desk }) {
  const [height, setHeight] = useState(220);
  const counts: Record<Tab, number | undefined> = {
    positions: desk.positions?.length,
    groups: desk.groups?.length,
    open: desk.openOrders?.length,
    history: desk.history?.length,
  };
  const resize = (event: PointerEvent<HTMLDivElement>) => {
    if (event.buttons !== 1) return;
    const wanted = window.innerHeight - event.clientY - 24;
    setHeight(Math.max(140, Math.min(wanted, window.innerHeight / 2)));
  };
  const rows = lines(desk);
  const grid = {
    gridTemplateColumns: `${columns[desk.tab].map((column) => `minmax(0, ${column.weight}fr)`).join(" ")} ${ACTIONS[desk.tab]}px`,
  };
  return (
    <section
      className={`portfolio ${desk.health ? "" : "offline"}`}
      style={{ height: desk.panelCollapsed ? 32 : height }}
    >
      {!desk.panelCollapsed && (
        <div
          className="resize"
          onPointerDown={(event) => event.currentTarget.setPointerCapture?.(event.pointerId)}
          onPointerMove={resize}
        />
      )}
      <nav className="tabs">
        {TABS.map(([tab, name]) => (
          <button
            key={tab}
            className="button tab"
            aria-pressed={desk.tab === tab && !desk.panelCollapsed}
            onClick={() => desk.setTab(tab)}
          >
            {name}
            {counts[tab] === undefined ? "" : ` (${counts[tab]})`}
          </button>
        ))}
        {desk.tab === "positions" && desk.selectedPositions.size > 0 && (
          <button
            className="button"
            disabled={!desk.health || desk.accountMutation}
            onClick={() => desk.ask({ kind: "group", positionIds: [...desk.selectedPositions] })}
          >
            Group ({desk.selectedPositions.size})
          </button>
        )}
        <span className="spacer" />
        <button className="button" onClick={() => desk.togglePanel()}>
          {desk.panelCollapsed ? "Expand" : "Collapse"}
        </button>
      </nav>
      {!desk.panelCollapsed && (
        <div className="table" role="table">
          <div className="table-row table-head" role="row" style={grid}>
            {columns[desk.tab].map((column, index) => (
              <button
                key={column.title}
                role="columnheader"
                className={`label ${column.numeric ? "numeric" : ""}`}
                onClick={() => desk.sortBy(index)}
              >
                {column.title}
                {desk.sort?.column === index ? (desk.sort.ascending ? " ↑" : " ↓") : ""}
              </button>
            ))}
          </div>
          {desk.tableError && rows?.length ? <p className="warn small">{desk.tableError}</p> : null}
          {!rows?.length ? (
            <div className="empty">
              {desk.tableError ??
                (!desk.health
                  ? "Connect to the local host to load account data."
                  : desk.tableLoading
                    ? "Loading account data…"
                    : EMPTY[desk.tab])}
            </div>
          ) : (
            rows.map((line) => (
              <div
                key={line.key}
                role="row"
                className={`table-row ${line.kind === "detail" ? "detail-row" : ""}`}
                style={grid}
              >
                {line.cells.map((cell, index) => (
                  <span
                    key={index}
                    role="cell"
                    className={cell.numeric ? "numeric" : ""}
                    title={cell.text}
                  >
                    {cell.text}
                  </span>
                ))}
                <span className="row-actions">
                  <Actions desk={desk} line={line} />
                </span>
              </div>
            ))
          )}
        </div>
      )}
    </section>
  );
}

function Actions({ desk, line }: { desk: Desk; line: Line }) {
  const enabled = desk.health !== null;
  const loadable = enabled && !desk.builderLocked;
  const expand = (available: boolean) => (
    <button
      className="button"
      aria-label="Expand row"
      aria-expanded={desk.expanded.has(line.key)}
      disabled={!available}
      onClick={() => desk.toggleExpanded(line.key)}
    >
      {desk.expanded.has(line.key) ? "▾" : "▸"}
    </button>
  );
  switch (line.kind) {
    case "position": {
      const { position } = line;
      const selected = desk.selectedPositions.has(position.positionId);
      return (
        <>
          <button
            className="button"
            aria-pressed={selected}
            disabled={!enabled}
            onClick={() => desk.togglePosition(position.positionId)}
          >
            {selected ? "Selected" : "Select"}
          </button>
          <button
            className="button"
            disabled={!loadable}
            onClick={() => desk.requestLoad(position.underlyingSymbol, [position], true)}
          >
            Close
          </button>
        </>
      );
    }
    case "group": {
      const { group } = line;
      const editable = enabled && !desk.accountMutation;
      return (
        <>
          {expand(group.legs.length > 0)}
          <button
            className="button"
            disabled={!loadable}
            onClick={() => desk.requestLoad(group.symbol, group.legs, false)}
          >
            Analyze
          </button>
          <button
            className="button"
            disabled={!loadable}
            onClick={() => desk.requestLoad(group.symbol, group.legs, true)}
          >
            Close
          </button>
          <button
            className="button"
            disabled={!editable}
            onClick={() => desk.ask({ kind: "rename", groupId: group.groupId })}
          >
            Rename
          </button>
          <button
            className="button"
            disabled={!editable}
            onClick={() => desk.ask({ kind: "ungroup", groupId: group.groupId })}
          >
            Ungroup
          </button>
        </>
      );
    }
    case "order": {
      const { order } = line;
      if (desk.tab !== "open") return expand(order.fills.length > 0);
      return (
        <button
          className="button"
          disabled={!desk.canCancel(order)}
          onClick={() => desk.ask({ kind: "cancel", orderId: order.orderId })}
        >
          {order.status === "pendingCancel" ? "Requested" : "Cancel"}
        </button>
      );
    }
    case "detail":
      return null;
  }
}
