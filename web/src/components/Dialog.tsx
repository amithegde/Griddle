import { useState } from "react";

import type { Confirmation, Desk } from "../desk";
import { symbolName } from "../format";
import { Button } from "../ui/Button";
import { Input } from "../ui/Field";
import { Modal } from "../ui/Modal";
import { orderTerms } from "./OrderRow";

function heading(confirmation: Confirmation): string {
  switch (confirmation.kind) {
    case "symbol":
      return `Discard the legs and load ${symbolName(confirmation.symbol)}?`;
    case "cancel":
      return `Cancel order ${confirmation.orderId}?`;
    case "legQuantity":
      return "Leg quantity";
    case "leaveOrder":
      return `Order ${confirmation.orderId} is still open. You can manage it on the Orders page. Start a new order?`;
    case "reconciled":
      return "Have you verified the order status at Schwab?";
    case "pauseTracking":
      return "Pause order tracking? Order status and fills, and reconciliation of sends with unknown outcome, then update only when something lists orders.";
    case "replaceTicket":
      return "Replace the builder ticket with this position order?";
  }
}

export function Dialog({ desk }: { desk: Desk }) {
  const confirmation = desk.confirmation!;
  const prompt = confirmation.kind === "legQuantity";
  const cancelOrder = confirmation.kind === "cancel"
    ? (desk.ticket.kind === "result" && desk.ticket.order.orderId === confirmation.orderId
      ? desk.ticket.order : confirmation.order)
    : null;
  const [input, setInput] = useState(() => {
    if (confirmation.kind === "legQuantity") {
      return String(desk.legs[confirmation.index]?.order.quantity ?? "");
    }
    return "";
  });
  const text = heading(confirmation);
  return (
    <Modal title={text} header={false} onClose={() => desk.dismissConfirmation()}>
      <form
        className="flex flex-col gap-4 p-4"
        onSubmit={(event) => {
          event.preventDefault();
          desk.confirm(input);
        }}
      >
        <div className="space-y-1">
          <p>{cancelOrder ? `Cancel ${cancelOrder.ticket.symbol} · ${orderTerms(cancelOrder)}?` : text}</p>
          {cancelOrder && <p className="text-sm text-secondary">
            {cancelOrder.filledQuantity === null ? "Filled quantity is unknown. "
              : `${cancelOrder.filledQuantity} of ${cancelOrder.ticket.quantity} filled. `}
            Schwab can fill the remaining quantity before it confirms cancellation.
          </p>}
        </div>
        {prompt && (
          <Input
            aria-label={text}
            inputMode="numeric"
            autoFocus
            value={input}
            onChange={(event) => setInput(event.target.value)}
          />
        )}
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            size="lg"
            autoFocus={!prompt}
            onClick={() => desk.dismissConfirmation()}
          >
            Back
          </Button>
          <Button variant="primary" size="lg">
            Confirm
          </Button>
        </div>
      </form>
    </Modal>
  );
}
