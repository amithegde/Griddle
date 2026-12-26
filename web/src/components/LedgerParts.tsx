// What the Positions and Orders pages share.
import { useState } from "react";

import type { OrderRole, OrderSummary, Strategy, TrackedPosition } from "../api.gen";
import type { Desk } from "../desk";
import { title } from "../format";
import { ROLES, terminalPosition } from "../orders";
import { pageHref } from "../pages";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Field, Select } from "../ui/Field";
import type { Ledger } from "./useLedger";

export function StrategyOptions({ strategies, empty = "Unassigned" }: { strategies: Strategy[]; empty?: string }) {
  return <>
    <option value="">{empty}</option>
    {strategies.map((strategy) =>
      <option key={strategy.strategyId} value={strategy.strategyId}>{strategy.name}</option>
    )}
  </>;
}

/** What went wrong or was done, over the page's lists. */
export function LedgerMessages({ ledger }: { ledger: Ledger }) {
  const { loadError, actionError, notice, book } = ledger;
  return <>
    {loadError && <Callout tone="warn" role="alert">{loadError}{book && " The displayed data may be out of date."}</Callout>}
    {actionError && <Callout tone="warn" role="alert">{actionError}</Callout>}
    {notice && <Callout tone="info" role="status">{notice}</Callout>}
  </>;
}

export function CancelAction({ desk, order, cancel }: { desk: Desk; order: OrderSummary; cancel: (order: OrderSummary) => void }) {
  return order.cancelable
    ? <Button variant="soft" disabled={!desk.canCancel(order)} onClick={() => cancel(order)}>Cancel order</Button> : null;
}

export function AssignForm({ order, positions, busy, assign }: {
  order: OrderSummary; positions: TrackedPosition[]; busy: boolean;
  assign: (positionId: string, role: OrderRole | null) => void;
}) {
  const [target, setTarget] = useState("");
  const [role, setRole] = useState<OrderRole | null>(null);
  const eligible = positions.filter((position) => !terminalPosition(position) && position.mode === order.tradeMode && position.symbol === order.ticket.symbol);
  if (!eligible.length) return <p className="mx-3 mb-3 ml-9 rounded-md bg-raised px-3 py-2 text-sm text-secondary">
    No {order.tradeMode} position in {order.ticket.symbol}. <a href={pageHref("positions")} className="text-accent underline">Create a position</a>
  </p>;
  return <form className="mx-3 mb-3 ml-9 flex flex-wrap items-end gap-2 rounded-md bg-raised px-3 py-2" onSubmit={(event) => {
    event.preventDefault();
    if (eligible.some((position) => position.positionId === target)) assign(target, role);
  }}>
    <Field label="Assign to"><Select value={target} onChange={(event) => setTarget(event.target.value)}>
      <option value="">Select a position</option>
      {eligible.map((position) => <option key={position.positionId} value={position.positionId}>{position.name}</option>)}
    </Select></Field>
    <Field label="Assign as"><Select value={role ?? ""} onChange={(event) => setRole((event.target.value || null) as OrderRole | null)}>
      <option value="">Keep or infer role</option>
      {ROLES.map((each) => <option key={each} value={each}>{title(each)}</option>)}
    </Select></Field>
    <Button type="submit" disabled={!target || busy}>Assign order</Button>
  </form>;
}
