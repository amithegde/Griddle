import { useEffect, useState } from "react";

import { routes, type OrderRole, type Strategy, type TrackedPosition } from "../api.gen";
import type { Desk } from "../desk";
import { title } from "../format";
import { ROLES, terminalPosition } from "../orders";
import { builderHref, pageHref, settingsHref } from "../pages";
import { Callout } from "../ui/Callout";
import { Field, Select } from "../ui/Field";
import { Segmented } from "../ui/Segmented";
import { StrategyOptions } from "./LedgerParts";
import { errorText } from "./useLedger";

export function OrderMode({ desk }: { desk: Desk }) {
  const trade = desk.trade;
  return <div className="flex items-center justify-between gap-2">
    <span className="text-sm text-secondary">Trade mode</span>
    <Segmented label="Trade mode" value={trade.mode} onChange={(mode) => {
      if (mode !== trade.mode) desk.setTrade({ mode, role: mode === "paper" ? null : trade.role });
    }}
      options={[{ value: "paper", name: "Paper" }, { value: "live", name: "Live" }]} />
  </div>;
}

/** How the order counts toward the builder's position. */
export function PositionRole({ desk }: { desk: Desk }) {
  return <Field label="Order role" inline>
    <Select className="max-w-40" value={desk.trade.role ?? ""}
      onChange={(event) => desk.setTrade({ role: (event.target.value || null) as OrderRole | null })}>
      <option value="">Infer from legs</option>
      {ROLES.map((role) => <option key={role} value={role}>{title(role)}</option>)}
    </Select>
  </Field>;
}

/** Where an order without a position is tracked. Choosing a position moves the draft there. */
export function TradeFields({ desk }: { desk: Desk }) {
  const [strategies, setStrategies] = useState<Strategy[]>([]);
  const [positions, setPositions] = useState<TrackedPosition[]>([]);
  const [positionError, setPositionError] = useState("");
  const [strategyError, setStrategyError] = useState("");
  const trade = desk.trade;
  const newPaperPosition = trade.mode === "paper";
  const [expanded, setExpanded] = useState(() => newPaperPosition && !trade.strategyId);
  useEffect(() => {
    let active = true;
    void desk.api.get<Strategy[]>(routes.STRATEGIES).then(
      (data) => { if (active) setStrategies(data); },
      (failure: unknown) => { if (active) setStrategyError(errorText(failure)); },
    );
    void desk.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS).then(
      (data) => { if (active) setPositions(data); },
      (failure: unknown) => { if (active) setPositionError(errorText(failure)); },
    );
    return () => { active = false; };
  }, [desk]);
  const selectable = positions.filter((position) =>
    !terminalPosition(position) && position.mode === trade.mode && position.symbol === desk.symbol
  );
  const strategy = strategies.find((each) => each.strategyId === trade.strategyId);
  // Several orders make one position, live as well, and the host tells each one's role.
  const several = desk.placed.length > 1;
  const tracking = strategy?.name
    ?? (newPaperPosition ? "New paper position" : several ? "New position" : "Assign after submit");
  return <>
  <details className="rounded-md border border-line" open={expanded}
    onToggle={(event) => setExpanded(event.currentTarget.open)}>
    <summary className="cursor-pointer wrap-anywhere px-2 py-1.5 text-sm">
      <span className="text-secondary">Track as</span> <strong>{tracking}</strong>
      {trade.role && !several && <span className="text-muted"> · {title(trade.role)}</span>}
    </summary>
    <div className="flex flex-col gap-2 border-t border-line p-2">
      {!several && <Field label="Order role">
        <Select value={trade.role ?? ""}
          onChange={(event) => desk.setTrade({ role: (event.target.value || null) as OrderRole | null })}>
          <option value="">{newPaperPosition ? "Opening (automatic)" : "Assign later"}</option>
          {ROLES.map((role) => <option key={role} value={role} disabled={newPaperPosition && role !== "opening"}>{title(role)}</option>)}
        </Select>
      </Field>}
    <Field label="Position">
      <Select value="" onChange={(event) => {
        const chosen = selectable.find((position) => position.positionId === event.target.value);
        if (!chosen) return;
        const apply = () => {
          if (desk.moveDraftTo(chosen)) window.location.hash = builderHref(chosen.positionId);
        };
        if (desk.hasDraft(chosen.positionId)) desk.ask({ kind: "replaceTicket", apply });
        else apply();
      }}>
        <option value="">{newPaperPosition || several ? "Create on submit" : "Assign later"}</option>
        {selectable.map((position) =>
          <option key={position.positionId} value={position.positionId}>{position.name} · {title(position.state)} · {position.positionId.slice(4, 12)}</option>
        )}
      </Select>
    </Field>
    {!newPaperPosition && <a href={pageHref("positions")} className="self-start text-accent underline">Create a position</a>}
    <Field label="Strategy" hint={newPaperPosition ? "Required for a new paper position" : undefined}>
      <Select value={trade.strategyId ?? ""} aria-required={newPaperPosition}
        onChange={(event) => desk.setTrade({ strategyId: event.target.value || null })}>
        <StrategyOptions strategies={strategies} empty={newPaperPosition ? "Select a strategy" : undefined} />
      </Select>
    </Field>
    {newPaperPosition && !strategies.length && <a href={settingsHref("strategies")} className="self-start text-accent underline">Create a strategy</a>}
    </div>
  </details>
  {positionError && <Callout tone="warn">Position names unavailable. {positionError}</Callout>}
  {strategyError && <Callout tone="warn">Strategies unavailable. {strategyError}</Callout>}
  </>;
}
