import { useState } from "react";

import type { TrackedPosition } from "../api.gen";
import { keyId, type Desk } from "../desk";
import { MAX_ORDERS } from "../entry";
import { closingPicks, terminalPosition } from "../orders";
import { Callout } from "../ui/Callout";
import { Field, Select } from "../ui/Field";
import { Modal } from "../ui/Modal";
import { Segmented } from "../ui/Segmented";
import { cx } from "../ui/tone";
import { Chain } from "./Chain";
import { SidePanel } from "./SidePanel";

type Purpose = "custom" | "adjustment" | "closing" | "target" | "stop";

/** Uses the position's Builder draft and the same host-reviewed ticket. */
export function PositionOrderDialog({ desk, position, close }: {
  desk: Desk;
  position: TrackedPosition;
  close: () => void;
}) {
  const [selection, setSelection] = useState<{ order: Desk["order"]; purpose: Purpose } | null>(null);
  const purpose: Purpose = desk.order.orderExecution === "stop" ? "stop" : desk.order.profitTarget ? "target"
    : selection?.order === desk.order ? selection.purpose : "custom";
  const orders = closingPicks(position);
  const live = position.mode === "live";
  const editing = desk.ticket.kind === "editing";
  const showChain = editing && (purpose === "custom" || purpose === "adjustment");
  const choose = (next: Purpose) => {
    if (purpose === next && desk.legs.length > 0) return;
    const seed = next === "closing" || next === "target" || next === "stop";
    const apply = () => {
      const current = desk.position;
      if (!current || terminalPosition(current)) return;
      if (seed) {
        const picks = closingPicks(current);
        if (picks.length === 0 || picks.length > MAX_ORDERS) return;
        if (next === "target" && (current.mode !== "live" || picks.length !== 1)) return;
        if (next === "stop" && (current.mode !== "live" || picks.length !== 1 || picks[0]?.length !== 1)) return;
        if (!desk.startPositionOrders(current, picks)) return;
      }
      desk.setTrade({ role: next === "custom" ? null : next === "adjustment" ? "adjustment" : "closing" });
      if (next === "stop") desk.setOrderExecution("stop");
      else if (desk.order.orderExecution === "stop") desk.setOrderExecution("limit");
      desk.setProfitTarget(next === "target");
      setSelection({ order: desk.order, purpose: next });
    };
    if (seed && desk.hasDraft(position.positionId)) desk.ask({ kind: "replaceTicket", apply });
    else apply();
  };

  return <Modal title={`Add order · ${position.name}`} width="lg" onClose={close}>
    {terminalPosition(position) && editing ? (
      <Callout className="m-3" tone="warn" role="status">This position is read-only because it is closed.</Callout>
    ) : (
      <div className="flex min-h-0 flex-col gap-2 overflow-y-auto p-3">
        <div className="flex flex-wrap items-center gap-2" inert={!editing}>
          <Segmented label="Order purpose" value={purpose} onChange={choose} options={[
            { value: "custom", name: "Custom" },
            { value: "adjustment", name: "Adjustment" },
            { value: "closing", name: "Closing", disabled: orders.length > 0 && orders.length <= MAX_ORDERS ? undefined : "A close requires known held contracts within the batch size limit" },
            { value: "target", name: "Profit target", disabled: live && orders.length === 1 ? undefined : "A resting profit target requires a live position that closes in one order" },
            { value: "stop", name: "Stop loss", disabled: live && orders.length === 1 && orders[0]?.length === 1 ? undefined : "A stop preset requires a live position with one held option" },
          ]} />
        </div>
        {purpose === "target" && editing && <p className="text-sm text-secondary">
          Enter the closing price per spread for the profit target.
        </p>}
        <div className={cx("grid min-h-0 gap-2", showChain && "md:grid-cols-[minmax(0,1fr)_minmax(20rem,0.8fr)]")}>
          {showChain && (
            <div className="flex min-h-0 flex-col gap-2 md:col-start-1 md:row-start-1">
              <Field label="Expiration" className="max-w-64">
                <Select value={desk.activeExpiry ? keyId(desk.activeExpiry) : ""} onChange={(event) => {
                  const expiry = desk.expirations?.find(({ key }) => keyId(key) === event.target.value);
                  if (expiry) desk.selectExpiry(expiry.key);
                }}>
                  <option value="" disabled>Select expiration</option>
                  {desk.expirations?.map(({ key }) => <option value={keyId(key)} key={keyId(key)}>
                    {key.date} · {key.root} {key.settlement.toUpperCase()}
                  </option>)}
                </Select>
              </Field>
              <div className="flex h-[min(52vh,27rem)] min-w-0 flex-col"><Chain desk={desk} /></div>
            </div>
          )}
          <SidePanel desk={desk} profitTarget={purpose === "target"} className="min-h-104" />
        </div>
      </div>
    )}
  </Modal>;
}
