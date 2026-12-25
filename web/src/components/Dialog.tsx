import { useState } from "react";

import type { Confirmation, Desk } from "../desk";
import { symbolName } from "../format";

function heading(confirmation: Confirmation): string {
  switch (confirmation.kind) {
    case "symbol":
      return `Discard the legs and load ${symbolName(confirmation.symbol)}?`;
    case "cancel":
      return `Cancel order ${confirmation.orderId}?`;
    case "legQuantity":
      return "Leg quantity";
    case "leaveOrder":
      return `Order ${confirmation.orderId} is still open. After this, only Schwab or the griddle CLI can cancel it. Start a new order?`;
    case "reconciled":
      return "Have you verified the order status at Schwab?";
    case "pauseTracking":
      return "Pause order tracking? Order status and fills, and reconciliation of sends with unknown outcome, then update only when something lists orders.";
  }
}

export function Dialog({ desk }: { desk: Desk }) {
  const confirmation = desk.confirmation!;
  const prompt = confirmation.kind === "legQuantity";
  const [input, setInput] = useState(() => {
    if (confirmation.kind === "legQuantity") {
      return String(desk.legs[confirmation.index]?.order.quantity ?? "");
    }
    return "";
  });
  return (
    <div className="backdrop">
      <form
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-label={heading(confirmation)}
        onSubmit={(event) => {
          event.preventDefault();
          desk.confirm(input);
        }}
      >
        <p>{heading(confirmation)}</p>
        {prompt && (
          <input
            className="input"
            aria-label={heading(confirmation)}
            autoComplete="off"
            autoFocus
            value={input}
            onChange={(event) => setInput(event.target.value)}
          />
        )}
        <div className="actions end">
          <button
            type="button"
            className="button"
            autoFocus={!prompt}
            onClick={() => desk.dismissConfirmation()}
          >
            Back
          </button>
          <button className="button primary">Confirm</button>
        </div>
      </form>
    </div>
  );
}
